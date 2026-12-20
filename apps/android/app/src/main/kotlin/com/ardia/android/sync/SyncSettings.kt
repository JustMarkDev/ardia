package com.ardia.android.sync

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipboardManager
import android.net.Uri
import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.ardia.android.theme.MaterialType
import com.ardia.android.ui.SettingsBadgeTints
import com.ardia.android.ui.SettingsButtonRow
import com.ardia.android.ui.SettingsGroup
import com.ardia.android.ui.SettingsHero
import com.ardia.android.ui.SettingsHeroTile
import com.ardia.android.ui.SettingsIconBadge
import com.ardia.android.ui.SettingsNavRow
import com.ardia.android.ui.Symbol
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Spacing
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

private enum class SyncSetupStage { Overview, Connect, Phrase }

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
        SettingsHero(
            title = "Sync With Mac",
            subtitle = legacySyncProblem,
            leading = { SettingsHeroTile(ArdiaSymbols.macbookAndIphone, SettingsBadgeTints.blue) },
        )
    } else if (state.pairing == null) {
        var stage by remember { mutableStateOf(if (state.phraseAdded) SyncSetupStage.Connect else SyncSetupStage.Overview) }
        BackHandler(enabled = stage != SyncSetupStage.Overview && !state.connecting) {
            stage = if (stage == SyncSetupStage.Phrase) SyncSetupStage.Connect else SyncSetupStage.Overview
        }
        AnimatedContent(targetState = stage, label = "sync-setup-stage") { shown ->
            Column(Modifier.fillMaxWidth()) {
                when (shown) {
                    SyncSetupStage.Overview -> SyncOverview(
                        offersDrive = useDrive != null,
                        onConnect = { stage = SyncSetupStage.Connect },
                    )
                    SyncSetupStage.Connect -> SyncConnectSteps(
                        sync = sync,
                        state = state,
                        chooseFolder = { picker.launch(null) },
                        useDrive = useDrive,
                        onEnterPhrase = { stage = SyncSetupStage.Phrase },
                    )
                    SyncSetupStage.Phrase -> SyncPhraseEntry(
                        sync = sync,
                        onDone = { stage = SyncSetupStage.Connect },
                    )
                }
            }
        }
    } else {
        PairedPage(sync, state, choose = { picker.launch(null) }, useDrive = useDrive)
    }
}

@Composable
private fun SyncOverview(offersDrive: Boolean, onConnect: () -> Unit) {
    SettingsHero(
        title = "Sync With Mac",
        subtitle = "Keep your tabs, spaces, bookmarks, and history in sync across your Mac and phone.",
        leading = { SettingsHeroTile(ArdiaSymbols.macbookAndIphone, SettingsBadgeTints.blue) },
        action = {
            Button(
                onClick = onConnect,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp).height(40.dp),
                shape = Corners.pill,
                contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 0.dp),
            ) {
                Text("Connect to Your Mac", style = MaterialType.labelLarge, maxLines = 1)
            }
        },
    )
    SettingsGroup(
        header = "What You Get",
        footer = if (offersDrive) {
            "End-to-end encrypted in Google Drive or your chosen sync folder."
        } else {
            "End-to-end encrypted in your sync folder."
        },
    ) {
        item { BenefitRow(ArdiaSymbols.macbook, "Your Mac’s Tabs") }
        item { BenefitRow(ArdiaSymbols.pinFill, "Pinned Tabs and Spaces") }
        item { BenefitRow(ArdiaSymbols.paperplaneFill, "Send Tabs Both Ways") }
        item { BenefitRow(ArdiaSymbols.clockArrowCirclepath, "History and Bookmarks") }
    }
}

@Composable
private fun BenefitRow(vector: ImageVector, title: String) {
    SettingsNavRow(
        title = title,
        leading = { SettingsIconBadge(vector, SettingsBadgeTints.blue) },
    )
}

private enum class StepProgress { Upcoming, Current, Done }

@Composable
private fun SyncConnectSteps(
    sync: AndroidSync,
    state: SyncState,
    chooseFolder: () -> Unit,
    useDrive: (() -> Unit)?,
    onEnterPhrase: () -> Unit,
) {
    val context = LocalContext.current
    var scanning by remember { mutableStateOf(false) }
    val canScan = remember(context) { offersSyncCodeScan(context) }
    val scheme = MaterialTheme.colorScheme
    SettingsHero(
        title = "Connect to Your Mac",
        subtitle = null,
        leading = { SettingsHeroTile(ArdiaSymbols.macbookAndIphone, SettingsBadgeTints.blue) },
    )
    SettingsGroup(footer = "Your recovery phrase stays in this phone’s secure storage.") {
        custom {
            Column(Modifier.fillMaxWidth().padding(Spacing.page), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                SetupStep(
                    number = 1,
                    title = "Show the Code on Your Mac",
                    detail = "Settings › General › Sync › Connect Another Device",
                    progress = if (state.phraseAdded) StepProgress.Done else StepProgress.Current,
                ) {
                    if (state.phraseAdded) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Symbol(ArdiaSymbols.checkmarkCircleFill, size = 18.dp, tint = SettingsBadgeTints.green.container)
                            Text(
                                "Recovery Phrase Added",
                                modifier = Modifier.weight(1f),
                                style = MaterialType.bodyMedium.copy(fontWeight = FontWeight.Medium),
                                color = SettingsBadgeTints.green.container,
                            )
                            TextButton(onClick = {
                                sync.forgetPhrase()
                                onEnterPhrase()
                            }) { Text("Change") }
                        }
                    } else {
                        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            if (canScan) {
                                Button(
                                    onClick = { scanning = true },
                                    modifier = Modifier.fillMaxWidth().height(38.dp),
                                    shape = Corners.pill,
                                    contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 12.dp, vertical = 0.dp),
                                ) {
                                    Symbol(ArdiaSymbols.qrcodeViewfinder, size = 16.dp, tint = scheme.onPrimary)
                                    Spacer(Modifier.width(6.dp))
                                    Text("Scan Code", style = MaterialType.labelMedium, maxLines = 1)
                                }
                            }
                            FilledTonalButton(
                                onClick = onEnterPhrase,
                                modifier = Modifier.fillMaxWidth().height(38.dp),
                                shape = Corners.pill,
                                contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 12.dp, vertical = 0.dp),
                            ) {
                                Symbol(ArdiaSymbols.characterCursorIbeam, size = 16.dp, tint = scheme.onSecondaryContainer)
                                Spacer(Modifier.width(6.dp))
                                Text("Enter Recovery Phrase", style = MaterialType.labelMedium, maxLines = 1)
                            }
                        }
                    }
                }
                HorizontalDivider(color = scheme.outlineVariant.copy(alpha = 0.45f))
                SetupStep(
                    number = 2,
                    title = if (useDrive != null) "Choose Where Your Mac Syncs" else "Choose the Ardia Sync Folder",
                    detail = if (useDrive != null) {
                        "Choose Google Drive or the folder your Mac syncs to."
                    } else {
                        "Choose the folder your Mac syncs to, for example in Dropbox or on this phone."
                    },
                    progress = if (state.phraseAdded) StepProgress.Current else StepProgress.Upcoming,
                ) {
                    if (state.phraseAdded) {
                        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (useDrive != null) {
                                Button(
                                    onClick = useDrive,
                                    enabled = !state.connecting,
                                    modifier = Modifier.fillMaxWidth(),
                                    shape = Corners.pill,
                                ) {
                                    if (state.connecting) {
                                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = scheme.onPrimary)
                                    } else {
                                        Symbol(ArdiaSymbols.checkmarkIcloudFill, size = 18.dp, tint = scheme.onPrimary)
                                    }
                                    Spacer(Modifier.width(8.dp))
                                    Text(if (state.connecting) "Connecting…" else SyncLocation.Drive.NAME)
                                }
                            }
                            if (useDrive != null) {
                                FilledTonalButton(
                                    onClick = chooseFolder,
                                    enabled = !state.connecting,
                                    modifier = Modifier.fillMaxWidth(),
                                    shape = Corners.pill,
                                ) {
                                    Symbol(ArdiaSymbols.folderFill, size = 18.dp, tint = scheme.onSecondaryContainer)
                                    Spacer(Modifier.width(8.dp))
                                    Text("Choose Folder…")
                                }
                            } else {
                                Button(
                                    onClick = chooseFolder,
                                    enabled = !state.connecting,
                                    modifier = Modifier.fillMaxWidth(),
                                    shape = Corners.pill,
                                ) {
                                    if (state.connecting) {
                                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = scheme.onPrimary)
                                    } else {
                                        Symbol(ArdiaSymbols.folderFill, size = 18.dp, tint = scheme.onPrimary)
                                    }
                                    Spacer(Modifier.width(8.dp))
                                    Text(if (state.connecting) "Connecting…" else "Choose Folder…")
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Problem(state.problem)
    if (scanning) SyncCodeScanner(sync, onDone = { scanning = false })
}

@Composable
private fun SetupStep(
    number: Int,
    title: String,
    detail: String,
    progress: StepProgress,
    content: @Composable () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val alpha = if (progress == StepProgress.Upcoming) 0.45f else 1f
    Row(
        Modifier.fillMaxWidth().alpha(alpha),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Box(
            Modifier
                .padding(top = 2.dp)
                .size(26.dp)
                .clip(CircleShape)
                .then(
                    when (progress) {
                        StepProgress.Done -> Modifier.background(SettingsBadgeTints.green.container)
                        StepProgress.Current -> Modifier.background(scheme.primary)
                        StepProgress.Upcoming -> Modifier.border(1.5.dp, scheme.outline, CircleShape)
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (progress == StepProgress.Done) {
                Symbol(ArdiaSymbols.checkmark, size = 14.dp, tint = SettingsBadgeTints.green.content)
            } else {
                Text(
                    number.toString(),
                    style = MaterialType.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = if (progress == StepProgress.Current) scheme.onPrimary else scheme.onSurfaceVariant,
                )
            }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(title, style = MaterialType.titleSmall, color = scheme.onSurface)
            Text(detail, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
            Spacer(Modifier.height(2.dp))
            content()
        }
    }
}

@Composable
private fun SyncPhraseEntry(sync: AndroidSync, onDone: () -> Unit) {
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    var phrase by remember { mutableStateOf("") }
    val check = remember(phrase) { if (phrase.isBlank()) null else sync.checkPhrase(phrase) }
    val count = check?.wordCount?.toInt() ?: 0
    val expected = check?.expectedWords?.toInt() ?: 24
    val hasError = check != null && (check.unknownWordIndexes.isNotEmpty() || count > expected)
    SettingsGroup(
        footer = check?.let {
            phraseWords(count, expected, it.unknownWordIndexes.map { idx -> idx.toInt() })
        } ?: "Enter the 24 words from your Mac, separated by spaces.",
    ) {
        custom {
            Column(Modifier.fillMaxWidth().padding(Spacing.page), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("Recovery Phrase", modifier = Modifier.weight(1f), style = MaterialType.titleSmall, color = scheme.onSurface)
                    Text(
                        "$count of $expected",
                        style = MaterialType.labelMedium.copy(fontFamily = FontFamily.Monospace),
                        color = if (count > expected) scheme.error else scheme.onSurfaceVariant,
                    )
                }
                OutlinedTextField(
                    value = phrase,
                    onValueChange = { phrase = it.take(1024) },
                    modifier = Modifier.fillMaxWidth(),
                    minLines = 4,
                    textStyle = MaterialType.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                    placeholder = { Text("Enter your 24-word recovery phrase") },
                    isError = hasError,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Done,
                    ),
                )
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (phrase.isEmpty()) {
                        FilledTonalButton(
                            onClick = {
                                val clipboard = context.getSystemService(ClipboardManager::class.java)
                                val pasted = clipboard?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()
                                if (!pasted.isNullOrBlank()) phrase = pasted.take(1024)
                            },
                            shape = Corners.pill,
                        ) {
                            Symbol(ArdiaSymbols.docOnDoc, size = 16.dp, tint = scheme.onSecondaryContainer)
                            Spacer(Modifier.width(6.dp))
                            Text("Paste")
                        }
                    }
                    Spacer(Modifier.weight(1f))
                    Button(
                        enabled = check?.isValid == true,
                        onClick = {
                            if (sync.usePhrase(phrase)) {
                                phrase = ""
                                onDone()
                            }
                        },
                        shape = Corners.pill,
                    ) {
                        Text("Use Phrase")
                    }
                }
            }
        }
    }
}

@Composable
private fun PairedPage(sync: AndroidSync, state: SyncState, choose: () -> Unit, useDrive: (() -> Unit)?) {
    val scope = rememberCoroutineScope()
    val now by rememberMinuteClock()
    var confirmStop by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    val pairing = state.pairing ?: return
    val scheme = MaterialTheme.colorScheme
    val busy = state.cycling || state.connecting
    SettingsHero(
        title = "Sync With Mac",
        subtitle = syncStatusWords(state, now),
        leading = { SettingsHeroTile(ArdiaSymbols.macbookAndIphone, SettingsBadgeTints.blue) },
        action = if (state.health is SyncHealth.Ok || state.health == SyncHealth.Offline || busy) {
            {
                FilledTonalButton(
                    enabled = !busy,
                    onClick = { scope.launch { sync.cycleNow() } },
                    shape = Corners.pill,
                ) {
                    if (busy) {
                        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = scheme.onSecondaryContainer)
                    } else {
                        Symbol(ArdiaSymbols.arrowTriangle2Circlepath, size = 18.dp, tint = scheme.onSecondaryContainer)
                    }
                    Spacer(Modifier.width(8.dp))
                    Text(if (busy) "Syncing…" else "Sync Now")
                }
            }
        } else {
            null
        },
    )
    if (state.pending > 0u) {
        SettingsGroup {
            item {
                SettingsNavRow(
                    title = "Waiting to send",
                    value = "${state.pending} change${if (state.pending == 1uL) "" else "s"}",
                    leading = { SettingsIconBadge(ArdiaSymbols.clockArrowCirclepath, SettingsBadgeTints.blue) },
                )
            }
        }
    }
    healthAdvice(state.health, pairing.usesDrive)?.let { Explain(it) }
    val devices = state.view?.devices.orEmpty().filter { !it.isCurrent }
    if (devices.isNotEmpty()) {
        SettingsGroup(header = "Devices") {
            devices.forEach { device ->
                item { DeviceRow(device, now) }
            }
        }
    }
    SettingsGroup(
        header = "This Phone",
        footer = "Shown on your Mac. Encrypted so only your devices can read it.",
    ) {
        item {
            SettingsNavRow(
                title = pairing.deviceName.ifEmpty { sync.deviceName },
                detail = "Name your Mac sees",
                leading = { SettingsIconBadge(ArdiaSymbols.iphone, SettingsBadgeTints.blue) },
                onClick = { naming = true },
            )
        }
        if (pairing.usesDrive) {
            val reconnect = state.health == SyncHealth.FolderProblem
            item {
                SettingsNavRow(
                    title = SyncLocation.Drive.NAME,
                    detail = if (reconnect) "Reconnect your Google account" else "Signed in to your Mac’s Google account",
                    leading = { SettingsIconBadge(ArdiaSymbols.checkmarkIcloudFill, SettingsBadgeTints.blue) },
                    enabled = !state.connecting && useDrive != null,
                    onClick = useDrive,
                )
            }
            item {
                SettingsNavRow(
                    title = "Use a folder instead",
                    leading = { SettingsIconBadge(ArdiaSymbols.folderFill, SettingsBadgeTints.blue) },
                    enabled = !state.connecting,
                    onClick = choose,
                )
            }
        } else {
            item {
                SettingsNavRow(
                    title = "Folder",
                    value = pairing.folderName.ifEmpty { "Sync folder" },
                    leading = { SettingsIconBadge(ArdiaSymbols.folderFill, SettingsBadgeTints.blue) },
                    enabled = !state.connecting,
                    onClick = choose,
                )
            }
            if (useDrive != null) {
                item {
                    SettingsNavRow(
                        title = "Use Google Drive instead",
                        leading = { SettingsIconBadge(ArdiaSymbols.checkmarkIcloudFill, SettingsBadgeTints.blue) },
                        enabled = !state.connecting,
                        onClick = useDrive,
                    )
                }
            }
        }
    }
    Problem(state.problem)
    SettingsGroup(footer = "This phone stops syncing. Its tabs stay here.") {
        item {
            SettingsButtonRow(
                title = if (state.stopping) "Stopping…" else "Stop Syncing…",
                destructive = true,
                enabled = !state.stopping,
                busy = state.stopping,
                leading = { SettingsIconBadge(ArdiaSymbols.stopCircleFill, SettingsBadgeTints.pink) },
                onClick = { confirmStop = true },
            )
        }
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
                }) { Text("Stop syncing", color = scheme.error) }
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
    SettingsNavRow(
        title = device.name.ifEmpty { if (device.kind == DeviceKind.MAC) "Mac" else "Phone" },
        value = seen,
        leading = { SettingsIconBadge(vector, SettingsBadgeTints.blue) },
    )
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
